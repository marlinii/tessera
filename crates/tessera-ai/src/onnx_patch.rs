//! Bring an old ONNX file up to what the runtime accepts, without a protobuf
//! dependency.
//!
//! SFace was exported by an old converter, and two habits of the time stop
//! rten from running it:
//!
//! - `Dropout` carries a `ratio` *attribute*, which later opsets made an
//!   input; rten refuses the old form. At inference a dropout is the identity
//!   whatever its ratio, so the attribute is dropped.
//! - Every weight is listed among the graph's *inputs* as well as its
//!   initializers, and rten then waits for the caller to supply all 174 of
//!   them ("missing input"). Inputs that are initializers are dropped; the
//!   weights stay where they are.
//! - Each node is *named* after the value it produces (`pre_fc1` makes
//!   `pre_fc1`), and rten resolves names in one space, so the consumer finds
//!   the node where it wanted the value. Node names are optional in ONNX and
//!   carry no meaning at run time, so they are dropped.
//!
//! Only the three levels on the way to a node are decoded — model → graph →
//! node — and every other field is copied through byte for byte.

/// One protobuf field: its number, wire type, and the raw bytes of its value
/// (for length-delimited fields, the payload without the length prefix).
struct Field<'a> {
    number: u64,
    wire: u8,
    value: &'a [u8],
}

fn varint(buf: &[u8], at: &mut usize) -> Option<u64> {
    let mut out = 0u64;
    for shift in (0..64).step_by(7) {
        let b = *buf.get(*at)?;
        *at += 1;
        out |= u64::from(b & 0x7f) << shift;
        if b & 0x80 == 0 {
            return Some(out);
        }
    }
    None
}

fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

fn fields(buf: &[u8]) -> Option<Vec<Field<'_>>> {
    let mut at = 0;
    let mut out = Vec::new();
    while at < buf.len() {
        let key = varint(buf, &mut at)?;
        let (number, wire) = (key >> 3, (key & 7) as u8);
        let start = at;
        let value = match wire {
            0 => {
                varint(buf, &mut at)?;
                &buf[start..at]
            }
            1 => {
                at += 8;
                buf.get(start..at)?
            }
            2 => {
                let len = varint(buf, &mut at)? as usize;
                let begin = at;
                at += len;
                buf.get(begin..at)?
            }
            5 => {
                at += 4;
                buf.get(start..at)?
            }
            _ => return None,
        };
        out.push(Field {
            number,
            wire,
            value,
        });
    }
    Some(out)
}

fn put(out: &mut Vec<u8>, number: u64, wire: u8, value: &[u8]) {
    put_varint(out, (number << 3) | u64::from(wire));
    if wire == 2 {
        put_varint(out, value.len() as u64);
    }
    out.extend_from_slice(value);
}

// ModelProto.graph = 7; GraphProto.node = 1, .initializer = 5, .input = 11;
// TensorProto.name = 8; ValueInfoProto.name = 1; NodeProto.op_type = 4,
// NodeProto.attribute = 5.
const MODEL_GRAPH: u64 = 7;
const GRAPH_NODE: u64 = 1;
const GRAPH_INITIALIZER: u64 = 5;
const GRAPH_INPUT: u64 = 11;
const TENSOR_NAME: u64 = 8;
const VALUE_INFO_NAME: u64 = 1;
const NODE_NAME: u64 = 3;
const NODE_OP_TYPE: u64 = 4;
const NODE_ATTRIBUTE: u64 = 5;

fn patch_node(node: &[u8]) -> Option<Vec<u8>> {
    let fs = fields(node)?;
    let dropout = fs
        .iter()
        .any(|f| f.number == NODE_OP_TYPE && f.wire == 2 && f.value == b"Dropout");
    let mut out = Vec::with_capacity(node.len());
    for f in fs {
        if (dropout && f.number == NODE_ATTRIBUTE) || f.number == NODE_NAME {
            continue;
        }
        put(&mut out, f.number, f.wire, f.value);
    }
    Some(out)
}

fn name_of(message: &[u8], field: u64) -> Option<Vec<u8>> {
    fields(message)?
        .into_iter()
        .find(|f| f.number == field && f.wire == 2)
        .map(|f| f.value.to_vec())
}

fn patch_graph(graph: &[u8]) -> Option<Vec<u8>> {
    let fs = fields(graph)?;
    let weights: std::collections::HashSet<Vec<u8>> = fs
        .iter()
        .filter(|f| f.number == GRAPH_INITIALIZER && f.wire == 2)
        .filter_map(|f| name_of(f.value, TENSOR_NAME))
        .collect();
    let mut out = Vec::with_capacity(graph.len());
    for f in fs {
        if f.number == GRAPH_INPUT && f.wire == 2 {
            if let Some(name) = name_of(f.value, VALUE_INFO_NAME) {
                if weights.contains(&name) {
                    continue;
                }
            }
        }
        if f.number == GRAPH_NODE && f.wire == 2 {
            put(&mut out, f.number, f.wire, &patch_node(f.value)?);
        } else {
            put(&mut out, f.number, f.wire, f.value);
        }
    }
    Some(out)
}

/// The model with `Dropout` attributes and weight-inputs removed, or `None`
/// when the bytes are not a model this can read.
pub(crate) fn modernize(model: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(model.len());
    for f in fields(model)? {
        if f.number == MODEL_GRAPH && f.wire == 2 {
            put(&mut out, f.number, f.wire, &patch_graph(f.value)?);
        } else {
            put(&mut out, f.number, f.wire, f.value);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(parts: &[(u64, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        for (n, v) in parts {
            put(&mut out, *n, 2, v);
        }
        out
    }

    #[test]
    fn only_dropout_attributes_go() {
        let attr = msg(&[(1, b"ratio")]);
        let dropout = msg(&[(1, b"x"), (2, b"y"), (4, b"Dropout"), (5, &attr)]);
        let conv = msg(&[(1, b"y"), (2, b"z"), (4, b"Conv"), (5, &attr)]);
        let weight = msg(&[(8, b"w")]);
        let weight_input = msg(&[(1, b"w")]);
        let data_input = msg(&[(1, b"x")]);
        let graph = msg(&[
            (1, &dropout),
            (1, &conv),
            (2, b"g"),
            (5, &weight),
            (11, &weight_input),
            (11, &data_input),
        ]);
        let mut model = Vec::new();
        put(&mut model, 1, 0, &[7]); // ir_version, a varint
        put(&mut model, MODEL_GRAPH, 2, &graph);

        let patched = modernize(&model).unwrap();
        let top = fields(&patched).unwrap();
        assert_eq!(top[0].value, &[7]);
        let nodes: Vec<Vec<u8>> = fields(top[1].value)
            .unwrap()
            .into_iter()
            .filter(|f| f.number == GRAPH_NODE)
            .map(|f| f.value.to_vec())
            .collect();
        assert_eq!(nodes[0], msg(&[(1, b"x"), (2, b"y"), (4, b"Dropout")]));
        assert_eq!(nodes[1], conv, "other nodes keep their attributes");
        let inputs: Vec<Vec<u8>> = fields(top[1].value)
            .unwrap()
            .into_iter()
            .filter(|f| f.number == GRAPH_INPUT)
            .map(|f| f.value.to_vec())
            .collect();
        assert_eq!(inputs, vec![data_input], "the weight is no longer an input");

        // Nothing left to change: the bytes come back as they went in.
        assert_eq!(modernize(&patched).unwrap(), patched);
    }
}

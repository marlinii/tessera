//! Say whether this network's router would forward the relay's live port:
//! which of UPnP, NAT-PMP and PCP it answers. Asks only — forwards nothing.
//!
//! `cargo run -p tessera-relay --example router`

#[tokio::main]
async fn main() {
    match tessera_relay::forward::router().await {
        Some(p) if p.upnp || p.nat_pmp || p.pcp => println!(
            "the router answers{}{}{}: a relay here would ask it to forward its port by itself",
            if p.upnp { " UPnP" } else { "" },
            if p.nat_pmp { " NAT-PMP" } else { "" },
            if p.pcp { " PCP" } else { "" },
        ),
        _ => println!(
            "no router on this network answers UPnP, NAT-PMP or PCP: forward the port by hand, \
             or run the relay where it has a public address"
        ),
    }
}

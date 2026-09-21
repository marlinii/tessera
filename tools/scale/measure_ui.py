#!/usr/bin/env python3
"""Measure what the timeline costs the browser as the owner scrolls.

The grid renders every tile it has been given, and the timeline appends a
page each time the bottom comes into view. That is fine for a thousand
photos. This is what it does for fifty thousand.
"""
import base64, json, subprocess, sys, time, urllib.request
import websocket

PORT = 9340
BASE = sys.argv[1] if len(sys.argv) > 1 else "http://127.0.0.1:4591"
SCROLLS = int(sys.argv[2] if len(sys.argv) > 2 else 40)


def running():
    try:
        urllib.request.urlopen(f"http://127.0.0.1:{PORT}/json/version", timeout=1)
        return True
    except Exception:
        return False


if not running():
    subprocess.Popen(
        ["google-chrome", "--headless", "--disable-gpu", "--no-sandbox", "--disable-dev-shm-usage",
         f"--remote-debugging-port={PORT}", "--remote-allow-origins=*",
         "--window-size=1600,1000", "--hide-scrollbars", "about:blank"],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    for _ in range(60):
        if running():
            time.sleep(0.5)
            break
        time.sleep(0.2)

tab = next(t for t in json.load(urllib.request.urlopen(f"http://127.0.0.1:{PORT}/json/list")) if t["type"] == "page")
ws = websocket.create_connection(tab["webSocketDebuggerUrl"], timeout=120, suppress_origin=True)
n = 0


def send(method, params=None):
    global n
    n += 1
    ws.send(json.dumps({"id": n, "method": method, "params": params or {}}))
    while True:
        msg = json.loads(ws.recv())
        if msg.get("id") == n:
            if "error" in msg:
                raise RuntimeError(f"{method}: {msg['error']}")
            return msg.get("result", {})


def js(expr):
    r = send("Runtime.evaluate", {"expression": expr, "returnByValue": True, "awaitPromise": True})
    return r.get("result", {}).get("value")


send("Page.enable"); send("Runtime.enable"); send("Network.enable")
send("Network.setCacheDisabled", {"cacheDisabled": True})
send("Emulation.setDeviceMetricsOverride", {"width": 1600, "height": 1000, "deviceScaleFactor": 1, "mobile": False})
send("Page.navigate", {"url": BASE + "/"})
time.sleep(8)

print(f"{'pages':>6} {'tiles':>7} {'dom nodes':>10} {'heap MB':>8} {'scroll ms':>10} {'layout ms':>10} {'grid px':>12}")
# The grid lives in <main class="content">; the sidebar is also scrollable and
# is NOT what the owner scrolls to see more photos.
scroller = """document.querySelector('main.content')"""

rows = []
for i in range(SCROLLS):
    t0 = time.time()
    js(f"{scroller}.scrollTop = {scroller}.scrollHeight")
    time.sleep(1.2)                       # let the next page arrive and lay out
    scroll_ms = (time.time() - t0) * 1000
    # Time a forced layout: what a scroll frame has to pay.
    layout_ms = js("""(() => {
        const t = performance.now();
        document.body.getBoundingClientRect();
        void document.body.offsetHeight;
        return performance.now() - t;
    })()""")
    tiles = js("document.querySelectorAll('.tile').length")
    grid_h = js("Math.round(parseFloat(document.querySelector('.grid')?.style.height || '0'))")
    nodes = send("Runtime.evaluate", {"expression": "1"})  # keep the connection warm
    metrics = {m["name"]: m["value"] for m in send("Performance.getMetrics").get("metrics", [])} if False else {}
    dom_nodes = js("document.getElementsByTagName('*').length")
    heap = js("performance.memory ? Math.round(performance.memory.usedJSHeapSize/1048576) : -1")
    rows.append((i + 1, tiles, dom_nodes, heap, scroll_ms, layout_ms, grid_h))
    print(f"{i+1:6d} {tiles:7d} {dom_nodes:10d} {heap:8d} {scroll_ms:10.0f} {layout_ms:10.1f} {grid_h:12d}", flush=True)
    # The grid's own height is what grows as pages arrive; the tile count no
    # longer does, because only the visible rows exist.
    if len(rows) > 2 and rows[-1][6] == rows[-2][6] == rows[-3][6]:
        print("(grid stopped growing — end of the library)")
        break

json.dump(rows, open("/tmp/scale/ui_scroll.json", "w"))
open("/tmp/scale/ui_scroll.png", "wb").write(
    base64.b64decode(send("Page.captureScreenshot", {"format": "png"})["data"]))
print("\nwrote /tmp/scale/ui_scroll.json and ui_scroll.png")

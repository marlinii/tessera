TESSERA — your photo library, understood, on this machine
=========================================================

INSTALL
    ./install.sh               for this user; no root needed
    ./install.sh --autostart   …and start it whenever you log in

    Then open Tessera from your applications menu, or run:  tessera
    It opens in your browser at http://127.0.0.1:4321 — this machine only,
    signed in. Nobody else is: another account on this computer is turned
    away, and a browser that was not opened this way is asked to sign in.

    Or try it without installing:  ./tessera

FIRST RUN
    Type a photo folder into the box at the top and press Watch. Tessera
    reads it — it never changes, moves or deletes your photos — and keeps
    watching it for new ones.

    Tessera has no AI of its own and never downloads a model by itself.
    Descriptions, reading text, tags, search by meaning, faces and Studio's
    painted styles stay off until you give each one a brain on the Brains
    screen: a model on this computer (press Get it after seeing its size
    and licence, or point at one you have), a local server such as Ollama
    or LM Studio, or a service you sign in to. Anything that would send
    photos off this computer warns you first and records every photo sent.

WHERE THINGS ARE
    Program:   ~/.local/opt/tessera
    Library:   ~/.local/share/tessera   (database, previews, this hub's key,
                                         photos other hubs sent you)
    Log:       ~/.local/state/tessera/tessera.log

    Back up the library folder. The file hub.key in it is this library's
    identity to the hubs it shares with; lose it and they must pair again.
    api.token in it is the login; keep it to yourself.

    If you turn faces on, their templates are stored encrypted, under a key
    kept in your system keychain (GNOME Keyring or KWallet) — not in the
    library folder, so a backup of it holds templates nobody can read.
    Turning faces off destroys the key. On a computer with no keychain, set
    TESSERA_FACE_KEY_FILE to a file of your choosing for it.

AGENTS
    For an agent harness that runs a command:     tessera mcp --agent NAME
    For one that speaks MCP over HTTP: http://127.0.0.1:4321/mcp, with
    Authorization: Bearer <token>, where the token is the agent's own —
    make it on the Agents screen. It makes the harness that agent and no
    other, and opens MCP only, so each agent sees only what you grant it
    there. (tessera token prints your own token, which opens everything:
    keep it for your scripts.)

COMMANDS
    tessera            start it if needed and open it
    tessera stop       stop it          tessera status    is it running?
    tessera log        follow the log   tessera help      everything else

SETTINGS (environment variables, all optional)
    TESSERA_DATA       put the library somewhere else
    TESSERA_ADDR       listen elsewhere (default 127.0.0.1:4321)
    TESSERA_HUB_NAME   what other hubs see this one called
    TESSERA_RELAY      the relay to leave shares on while this is off
    TESSERA_FACE_KEY_FILE  where the face key lives, with no keychain
    TESSERA_NAT_RELAYS iroh relays (URLs, comma-separated) to carry live
                       connections your router will not let through —
                       yours, or ones you choose; none by default

SHARING
    Sharing with other Tessera hubs goes peer to peer over iroh, end to end
    encrypted, with no server of anyone's in the middle: hubs find each
    other through the BitTorrent DHT and the local network, and connect
    directly. Nothing is shared until you share it, with one paired hub at
    a time.

    So that peers can look through your shares (and add to them) while
    this computer is off, run a relay on a machine that stays on:

        tessera relay

    It prints an address; paste it into the Sharing screen — all of it,
    the part after # included: that is how your hub knows the relay's
    certificate. What it keeps is sealed to each peer — it can read no
    photo, place or album name.
    The same relay carries live connections between hubs whose routers
    will not let them meet directly; your hub and your peers use it by
    themselves. Behind a home router it asks the router to forward its
    ports; if the router will not, it says so — then forward TCP 3340 and
    UDP 7842 to it and start it with --host and your public address. Give your hub more
    than one relay, separated by ;, and your shares are kept on each.

UNINSTALL
    ~/.local/opt/tessera/uninstall.sh
    Removes the program. Your library stays until you delete it yourself.

LICENSE
    GNU Affero General Public License v3 — see LICENSE. The source is at
    the address you got this from; ask for it if you did not. Bundled data
    and fonts carry their own notices, in licenses/.

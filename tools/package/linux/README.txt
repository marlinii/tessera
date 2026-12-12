TESSERA - a local photo library with search and agent access
============================================================

INSTALL
    ./install.sh               install for this user (no root needed)
    ./install.sh --autostart   also start Tessera when you log in

    Then open Tessera from the applications menu, or run:  tessera
    It opens in your browser at http://127.0.0.1:4321, on this computer
    only, already signed in. Other accounts on this computer are refused,
    and a browser not opened this way is asked to sign in.

    To try it without installing:  ./tessera

FIRST RUN
    Enter a photo folder in the box at the top and press Watch. Tessera
    imports it without changing, moving or deleting your photos, and keeps
    watching the folder for new ones.

    Tessera does not include any AI models and never downloads one on its
    own. Descriptions, text recognition, tags, semantic search, faces and
    Studio's painted styles stay off until you add a provider for each on
    the Brains screen: a model on this computer (press Get it after seeing
    its size and licence, or select one you already have), a local server
    such as Ollama or LM Studio, or a hosted service you sign in to. Before
    any photo is sent off this computer, Tessera shows a warning, and it
    records every photo sent.

FILE LOCATIONS
    Program:   ~/.local/opt/tessera
    Library:   ~/.local/share/tessera   (database, previews, photos
                                         received from other hubs)
    Log:       ~/.local/state/tessera/tessera.log

    Back up the library folder. Write down the 24 recovery words shown in
    Security; they open the library and every backup of it. api.token in
    the library folder is the login, so keep it private.

    Face templates are stored encrypted, with a key kept in your system
    keychain (GNOME Keyring or KWallet) rather than in the library folder,
    so a backup of the folder contains no readable templates. Turning
    faces off destroys the key. On a computer without a keychain, set
    TESSERA_FACE_KEY_FILE to a file of your choice.

AGENTS
    For an agent harness that runs a command:     tessera mcp --agent NAME
    For one that uses MCP over HTTP: http://127.0.0.1:4321/mcp, with
    Authorization: Bearer <token>, where the token is created for that
    agent on the Agents screen. The token identifies the harness as that
    agent only and works only for MCP, so each agent can use only what you
    grant it there. (tessera token prints your own token, which has full
    access; use it only for your own scripts.)

COMMANDS
    tessera            start Tessera if needed and open it
    tessera stop       stop it          tessera status    check whether it runs
    tessera log        follow the log   tessera help      all commands

SETTINGS (environment variables, all optional)
    TESSERA_DATA           store the library in another folder
    TESSERA_ADDR           listen on another address (default 127.0.0.1:4321)
    TESSERA_HUB_NAME       the name other hubs see for this one
    TESSERA_RELAY          relays that hold shares while this computer is
                           off (separated by ;)
    TESSERA_FACE_KEY_FILE  the face key file, on computers without a keychain
    TESSERA_NAT_RELAYS     iroh relay URLs (separated by commas) for live
                           connections your router blocks; none by default

SHARING
    Sharing with other Tessera hubs is peer to peer over iroh, end-to-end
    encrypted, with no server in between. Hubs pair with an invite that
    contains their addresses, find each other again on the local network
    or through the BitTorrent DHT (which holds only a hub's relay, never
    its IP address), and connect directly when the network allows it.
    Nothing is shared until you share it, with one paired hub at a time.

    So that peers can browse and add to your shares while this computer is
    off, run a relay on a machine that stays on:

        tessera relay

    It prints an address. Paste the whole address into the Sharing screen,
    including the part after #, which identifies the relay's certificate.
    The relay stores shares encrypted for each peer and cannot read any
    photo, place or album name.

    The same relay carries live connections between hubs whose routers
    block direct connections; your hub and your peers use it automatically.
    Behind a home router it asks the router to forward its ports. If the
    router does not support this, the relay says so; in that case forward
    TCP 3340 and UDP 7842 to it and start it with --host and your public
    address. You can give your hub more than one relay, separated by ;,
    and your shares are stored on each.

UNINSTALL
    ~/.local/opt/tessera/uninstall.sh
    Removes the program. Your library stays until you delete it.

LICENSE
    GNU Affero General Public License v3; see LICENSE. The source code is
    available from where you obtained this bundle; ask for it if it was
    not provided. Bundled data and fonts have their own notices in
    licenses/.

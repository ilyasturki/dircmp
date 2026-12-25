# dircmp — manual pairing of a renamed folder
# Usage, from the repo root: cargo build --release && vhs assets/pairing.tape

Output assets/pairing.gif
Set FontSize 28
Set FontFamily "IosevkaTerm Nerd Font"
Set Width 1660
Set Height 700
Set Padding 40
Set Framerate 15
Set Theme { "name": "Adwaita Dark", "background": "#1d1d20", "foreground": "#ffffff", "cursor": "#ffffff", "selection": "#ffffff", "black": "#241f31", "red": "#c01c28", "green": "#2ec27e", "yellow": "#f5c211", "blue": "#1e78e4", "magenta": "#9841bb", "cyan": "#0ab9dc", "white": "#c0bfbc", "brightBlack": "#5e5c64", "brightRed": "#ed333b", "brightGreen": "#57e389", "brightYellow": "#f8e45c", "brightBlue": "#51a1ff", "brightMagenta": "#c061cb", "brightCyan": "#4fd2fd", "brightWhite": "#f6f5f4" }
Set TypingSpeed 50ms
Set Shell bash

Hide
Type 'export PATH="$PWD/target/release:$PATH" TZ=UTC demo=$(mktemp -d /tmp/shop.XXXX)'
Enter
Type 'bash assets/sample-tree.sh "$demo" && cd "$demo"'
Enter
Type 'export HOME=$demo XDG_CONFIG_HOME=$demo/config XDG_DATA_HOME=$demo/data XDG_CACHE_HOME=$demo/cache'
Enter
Type "clear"
Enter
Show

Type "dircmp left right"
Enter
# Before: services/ and providers/ are two unmatched entries
Sleep 2.5s

Type "j"
Sleep 250ms
Type "j"
Sleep 600ms
Type "m"
Sleep 1.3s

Tab
Sleep 600ms
Type "k"
Sleep 700ms
Type "m"
# After: one paired folder
Sleep 2.5s

Type "l"
Sleep 800ms
Type "j"
Sleep 3s

# deterministic dark OLED CLI hero capture driving the real fake-openai binary.
# run via `make media`.

Set Shell "bash"
Set Width 1280
Set Height 800
Set FontSize 16
Set Padding 28
Set WindowBar Colorful
Set BorderRadius 14
Set Margin 0
Set Framerate 30
Set TypingSpeed 5ms
Set Theme { "name": "khimaros-oled", "black": "#09090b", "red": "#f87171", "green": "#4ade80", "yellow": "#fbbf24", "blue": "#60a5fa", "magenta": "#c084fc", "cyan": "#22d3ee", "white": "#ececee", "brightBlack": "#52525b", "brightRed": "#fca5a5", "brightGreen": "#86efac", "brightYellow": "#fde68a", "brightBlue": "#93c5fd", "brightMagenta": "#d8b4fe", "brightCyan": "#67e8f9", "brightWhite": "#ffffff", "background": "#09090b", "foreground": "#ececee", "selection": "#232329", "cursor": "#ececee" }

Hide
Type `export PATH="$PWD/target/release:$PATH"`
Enter
Sleep 100ms
Type `export PS1="\[\e[38;2;139;139;146m\]$\[\e[0m\] "`
Enter
Sleep 100ms
Type `export PS2="\[\e[38;2;139;139;146m\]>\[\e[0m\] "`
Enter
Sleep 100ms
Type `clear`
Enter
Sleep 200ms
Show

Type `fake-openai --version`
Enter
Sleep 200ms

Type `exec 3< <(fake-openai --port 0); FAKE_PID=$!; read -r u <&3; echo "$u"`
Enter
Sleep 300ms

Type `BASE=${u#base_url=}; ADMIN=${BASE%/v1}/__admin`
Enter
Sleep 150ms

Type `curl -sw '\n' "$ADMIN/responses" -d '{`
Enter
Sleep 100ms
Type `"chunks": ["checking ", "a.rs"],`
Enter
Sleep 100ms
Type `"tool_calls": [{"id":"c1","type":"function","index":0,"function":{"name":"read","arguments":"{\"path\":\"a.rs\"}"}}]`
Enter
Sleep 100ms
Type `}'`
Enter
Sleep 300ms

Type `curl -s "$BASE/chat/completions" \`
Enter
Sleep 100ms
Type `  -d '{"model":"fake-model","messages":[{"role":"user","content":"inspect a.rs"}],"stream":true}'`
Enter
Sleep 400ms

Type `curl -s "$ADMIN/captures" | python3 -c \`
Enter
Sleep 100ms
Type `  'import json,sys; c=json.load(sys.stdin)["captures"][0]; print(json.dumps({"path":c["path"],"cache":c["cache"]}))'`
Enter
Sleep 400ms

Screenshot docs/media/hero.png

Hide
Type `kill "$FAKE_PID" 2>/dev/null || true; exec 3<&-`
Enter
Sleep 100ms

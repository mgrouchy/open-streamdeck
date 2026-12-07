#!/bin/sh
# Run from the checkout after cargo build --release.
set -eu
root=$(pwd -P)
scratch=$(/usr/bin/mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
export HOME="$scratch/home"
export OPEN_STREAMDECK="$root/target/release/open-streamdeck"
reject() { if "$@"; then echo 'unexpected success' >&2; exit 1; fi; }
skills="$HOME/.claude/skills"
staged() { /usr/bin/find "$skills" -name '.streamdeck-key.*' | grep -q .; }
# Failed installs leave no partial skill behind, so a retry is not refused.
mkdir -p "$skills"; chmod 500 "$skills"
reject "$root/tools/install-skill" claude 2> "$scratch/err"
grep -q 'check its permissions' "$scratch/err"
chmod 700 "$skills"
mkdir "$scratch/bin"
printf '#!/bin/sh\n: > "$3/partial"\nexit 1\n' > "$scratch/bin/cp"
chmod +x "$scratch/bin/cp"
reject env PATH="$scratch/bin:$PATH" "$root/tools/install-skill" claude 2> "$scratch/err"
grep -q 'nothing installed' "$scratch/err"
test ! -e "$skills/streamdeck-key"
reject staged
"$root/tools/install-skill" all
for client in claude codex pi; do "$root/tools/install-skill" "$client"; done
for home in "$HOME/.claude/skills" "$HOME/.agents/skills"; do
    diff -r "$root/skills/streamdeck-key" "$home/streamdeck-key"
    test -x "$home/streamdeck-key/scripts/add-key"
done
printf '\nlocal edits\n' >> "$HOME/.claude/skills/streamdeck-key/SKILL.md"
reject "$root/tools/install-skill" claude
grep -q 'local edits' "$HOME/.claude/skills/streamdeck-key/SKILL.md"

add="$HOME/.agents/skills/streamdeck-key/scripts/add-key"
p="$scratch/My layout"
mkdir "$p"; touch "$p/.deck-profile"
cp example/01.jpg "$p/08.jpg"
# Stage dirs left by a killed run are swept only when a day old and holding only actions.
mkdir "$p/.streamdeck-key.old" "$p/.streamdeck-key.keep" "$p/.streamdeck-key.new"
: > "$p/.streamdeck-key.old/05.action"
: > "$p/.streamdeck-key.keep/notes.txt"
touch -t 202001010000 "$p/.streamdeck-key.old" "$p/.streamdeck-key.keep"
cd "$scratch"
# If the authoring flow accidentally executes this binding it creates a sentinel.
"$add" "$p" 08 /usr/bin/touch 'two words; $HOME' "$scratch/executed"
test ! -e "$p/.streamdeck-key.old"
test -f "$p/.streamdeck-key.keep/notes.txt" && test -d "$p/.streamdeck-key.new"
test ! -e "$p/05.action"
rm -r "$p/.streamdeck-key.keep" "$p/.streamdeck-key.new"
printf '%s\n' /usr/bin/touch 'two words; $HOME' "$scratch/executed" > expected
cmp expected "$p/08.action"
cmp "$root/example/01.jpg" "$p/08.jpg"
reject "$add" "$p" 08 /bin/echo oops
cmp expected "$p/08.action"
ln -s "$scratch/absent" "$p/09.action"
reject "$add" "$p" 09 /bin/echo oops
test -L "$p/09.action" && test ! -e "$scratch/absent"
reject "$add" "$p" 16 /bin/echo oops
reject "$add" "$p" 01 relative
reject "$add" "$p" 01 /bin/echo 'a
b'
test ! -e "$p/01.action"
reject "$add" "$scratch" 01 /bin/echo
mkdir -p vendor.SDPROFILE/nested; touch vendor.SDPROFILE/nested/.deck-profile
ln -s "$scratch/vendor.SDPROFILE/nested" alias
reject "$add" alias 01 /bin/echo
test ! -e alias/01.action
printf 'not-absolute\n' > "$p/12.action"
reject "$add" "$p" 15 /bin/echo
test ! -e "$p/15.action"
rm "$p/12.action"
"$OPEN_STREAMDECK" check "$p"
test ! -e "$scratch/executed"
printf 'Skill installation and offline authoring: OK\n'
# A plugin binding is validated against the installed plugin and never executed.
export OPEN_STREAMDECK_PLUGINS="$scratch/plugins"
reject "$add" "$p" 12 deck:plugin mark 'two words'
mkdir -p "$OPEN_STREAMDECK_PLUGINS/mark"
printf '#!/bin/sh\ntouch "%s/plugin-ran"\n' "$scratch" > "$OPEN_STREAMDECK_PLUGINS/mark/run"
chmod 755 "$OPEN_STREAMDECK_PLUGINS/mark/run"
reject "$add" "$p" 12 deck:plugin 'Bad Name'
"$add" "$p" 12 deck:plugin mark 'two words'
printf '%s\n' deck:plugin mark 'two words' | cmp - "$p/12.action"
test ! -e "$scratch/plugin-ran"

#!/bin/sh
# Starts the dispatcher for the harness named in the first argument.
# An application opened from the desktop may not have Node on its PATH, so the path recorded by `hookloom setup` is used when there is one.
root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd) || exit 1
recorded="${XDG_CONFIG_HOME:-$HOME/.config}/hookloom/node"
node=node
if [ -r "$recorded" ]; then
  IFS= read -r node <"$recorded" || [ -n "$node" ] || exit 1
fi
exec "$node" "$root/dist/dispatcher.mjs" "$1"

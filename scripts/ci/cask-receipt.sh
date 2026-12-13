#!/usr/bin/env bash
# Use the full tap name to identify the receipt. Reading a recipe by name
# can fail after removal if Homebrew no longer trusts its tap.
check_cask_receipt() {
    brew info --json=v2 --cask --installed | tee "${3:-/dev/null}" |
        jq -se --arg cask "$1" --argjson expected "$2" '
            length == 1 and (.[0].casks |
                type == "array" and
                all(.[]; (.full_token | type == "string" and length > 0) and .installed != null) and
                (any(.[]; .full_token == $cask) == $expected))
        ' >/dev/null
}

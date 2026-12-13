#!/usr/bin/env bash
# Use the full tap name to identify the receipt. Reading a recipe by name
# can fail after removal if Homebrew no longer trusts its tap.
check_cask_receipt() {
    local room receipt
    brew info --json=v2 --cask --installed | tee "${3:-/dev/null}" |
        jq -se --arg cask "$1" --argjson expected "$2" '
            length == 1 and (.[0].casks |
                type == "array" and
                all(.[]; (.full_token | type == "string" and length > 0) and .installed != null) and
                (any(.[]; .full_token == $cask) == $expected))
        ' >/dev/null || return
    # Homebrew can skip a cask when its metadata cannot be loaded. Check
    # the fixture's receipt on disk as well, even after a successful read.
    room=$(brew --caskroom) || return
    [[ $room == /* ]] || return 1
    receipt="$room/${1##*/}/.metadata/INSTALL_RECEIPT.json"
    if [[ $2 == true ]]; then
        [[ -f $receipt ]]
    else
        [[ ! -e $receipt && ! -L $receipt ]]
    fi
}

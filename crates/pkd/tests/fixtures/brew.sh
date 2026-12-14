#!/bin/bash
# Synthetic manager. All mutable state stays in the test HOME.
set -euo pipefail
[[ -z ${LD_PRELOAD+x} && $HOMEBREW_NO_AUTO_UPDATE == 1 && $HOMEBREW_NO_INSTALL_CLEANUP == 1 ]]
if [[ -f $HOME/fail ]]; then
    echo 'synthetic native failure' >&2
    exit 1
fi
state=$(/bin/cat "$HOME/state.json" 2>/dev/null || echo '{"installed":null,"candidate":"1.0"}')
case "$1" in
    --prefix) echo "$HOME" ;;
    formulae) echo fixture ;;
    info)
        echo info >>"$HOME/queries.log"
        # A slow query, as Homebrew's can be on a cold runner.
        if [[ -f $HOME/slow-query ]]; then
            /bin/sleep "$(/bin/cat "$HOME/slow-query")"
        fi
        /usr/bin/jq -n --argjson s "$state" --arg args "$*" '{formulae: (if ($args|contains("--installed")) and $s.installed == null then [] else [{full_name:"fixture",desc:"Synthetic fixture",homepage:"",versions:{stable:$s.candidate},revision:0,installed:(if $s.installed then [{version:$s.installed}] else [] end),outdated:($s.installed != null and $s.installed != $s.candidate),dependencies:[]}] end)}'
        ;;
    update | install | upgrade | uninstall)
        case "$1" in
            update)
                [[ $# == 1 ]]
                # A slow index refresh, as `brew update` can be on a busy runner.
                if [[ -f $HOME/slow-update ]]; then
                    echo "$$" > "$HOME/update-pid"
                    /bin/sleep "$(/bin/cat "$HOME/slow-update")"
                fi
                if [[ -f $HOME/fail-update ]]; then
                    echo 'synthetic update failure' >&2
                    exit 1
                fi
                filter='.candidate="2.0"'
                ;;
            uninstall)
                [[ "$*" == 'uninstall --formula --force -- fixture' ]]
                filter='.installed=null'
                ;;
            *)
                [[ "${*:2}" == '--formula -- fixture' ]]
                filter='.installed=.candidate'
                ;;
        esac
        /usr/bin/jq "$filter" <<<"$state" >"$HOME/state.json"
        echo 'synthetic native progress'
        ;;
    *) exit 2 ;;
esac

#!/usr/bin/env bash
# Exercise the public command with fixed reports, without building or starting the app.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/scripts/tests"
cp scripts/verify-flow.sh "$work/scripts/"
cd "$work"
mkdir reports
export TMPDIR="$work/reports"
cat > cargo <<'STUB'
#!/usr/bin/env bash
printf '<%s>' "$@" >args
cat report
exit "$result"
STUB
chmod +x cargo
cp cargo scripts/tests/macos-gui.sh
export PATH="$work:$PATH" result=0

check() {
    local expected=$1 status=0
    shift
    scripts/verify-flow.sh "$@" >out 2>&1 || status=$?
    if [[ $status != "$expected" ]]; then
        cat out
        echo "Expected exit $expected for $*, got $status" >&2
        exit 1
    fi
}

pass() {
    local flow=$1 package=$2 target=$3
    shift 3
    local name args="<test><--locked><-p><$package><--test><$target><--><--format><pretty><--color><never><--exact>"
    : >report
    for name in "$@"; do
        echo "test $name ... ok" >>report
        args+="<$name>"
    done
    echo "test result: ok. $# passed; 0 failed; 0 ignored; 0 measured; 47 filtered out; finished in 0.02s" >>report
    check 0 "$flow"
    [[ $(cat args) == "$args" ]]
    cmp report out
}

pass cli pkd commands native_search_uses_installed_inventory_for_package_actions
pass install pkgdeck app search_debounces_ranks_and_installs
pass update pkgdeck app refresh_still_allows_checked_updates_after_checking
pass partial pkgdeck-core engine an_update_check_stream_keeps_installed_rows_and_source_failures
pass details pkgdeck ui a_source_that_failed_twice_shows_once_with_both_reasons
pass launch pkgdeck smoke the_window_opens_on_a_real_display a_missing_or_unreachable_display_reports_an_error_without_panicking
sed '2d' report >partial
mv partial report
check 1 launch
grep -Fq a_missing_or_unreachable_display_reports_an_error_without_panicking out

test_name=a_batch_rechecks_unreviewed_or_changed_plans_before_authorization
pass plan pkgdeck-core engine_flows "$test_name"
result=37 check 37 plan
cp report valid
sed '2d' valid >report
check 1 plan
grep -Fxq "Expected a completed run with 1 passed and no skips" out
for change in '1d' '2s/^/other /' 's/1 passed/0 passed/' 's/1 passed/11 passed/' 's/0 failed/1 failed/' \
    's/0 ignored/1 ignored/' 's/0 measured/1 measured/' 's/0 measured;/0 measuredX/' 's/ok$/ignored/' 's/^test /other test /' \
    's/ok$/okay/' 's/ \.\.\. ok$/ ??? ok/' 's/result: ok\./result: ok?/' 's/authorization/authorization_more/'; do
    sed "$change" valid >report
    check 1 plan
done
: >report
check 1 plan
echo 'test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 8 filtered out' >report
check 1 plan

echo 'Installed Cocoa startup passed 15 runs' >report
check 0 cocoa 'My App/pkgdeck'
[[ $(cat args) == '<My App/pkgdeck>' ]]
cmp report out
result=9 check 9 cocoa app
for line in '::warning::skipping the Cocoa startup check' 'Installed Cocoa startup passed 1 runs' \
    'not Installed Cocoa startup passed 15 runs' 'Installed Cocoa startup passed 15 runs?'; do
    echo "$line" >report
    check 1 cocoa app
    grep -Fxq "Cocoa startup did not complete all 15 runs" out
done
check 2
check 2 unknown
check 2 cli unexpected
check 2 cocoa
check 2 cocoa app extra
[[ -z $(ls -A reports) ]]
echo 'Flow checks passed'

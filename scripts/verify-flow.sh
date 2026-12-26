#!/usr/bin/env bash
# Run a focused check and reject a successful exit without the expected evidence.
set -euo pipefail
report=$(mktemp)
trap 'rm -f "$report"' EXIT

rust_tests() {
    local package=$1 target=$2 name
    shift 2
    cargo test --locked -p "$package" --test "$target" -- --format pretty --color never --exact "$@" | tee "$report"
    for name in "$@"; do
        grep -Fxq "test $name ... ok" "$report" || {
            echo "Missing passing test: $name" >&2
            exit 1
        }
    done
    grep -Eq "^test result: ok[.] $# passed; 0 failed; 0 ignored; 0 measured;" "$report" || {
        echo "Expected a completed run with $# passed and no skips" >&2
        exit 1
    }
}

case "$#:${1-}" in
    1:launch) rust_tests pkgdeck smoke the_window_opens_on_a_real_display a_missing_or_unreachable_display_reports_an_error_without_panicking ;;
    1:cli) rust_tests pkd commands native_search_uses_installed_inventory_for_package_actions ;;
    1:install) rust_tests pkgdeck app search_debounces_ranks_and_installs ;;
    1:plan) rust_tests pkgdeck-core engine_flows a_batch_rechecks_unreviewed_or_changed_plans_before_authorization ;;
    1:update) rust_tests pkgdeck app refresh_still_allows_checked_updates_after_checking ;;
    1:partial) rust_tests pkgdeck-core engine an_update_check_stream_keeps_installed_rows_and_source_failures ;;
    1:details) rust_tests pkgdeck ui a_source_that_failed_twice_shows_once_with_both_reasons ;;
    2:cocoa)
        bash "$(dirname "${BASH_SOURCE[0]}")/tests/macos-gui.sh" "$2" | tee "$report"
        grep -Fxq 'Installed Cocoa startup passed 15 runs' "$report" || {
            echo 'Cocoa startup did not complete all 15 runs' >&2
            exit 1
        }
        ;;
    *)
        echo 'Usage: scripts/verify-flow.sh launch|cli|install|plan|update|partial|details' >&2
        echo '       scripts/verify-flow.sh cocoa /path/to/pkgdeck' >&2
        exit 2
        ;;
esac

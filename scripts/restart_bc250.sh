#!/usr/bin/env bash
# Restarts the test daemon on the BC-250 from the freshly built binary; "top" raises the widget layer
# above windows so screenshots show it.
V='XDG_RUNTIME_DIR=/run/user/1000 ~/vitrina-build/target/release/vitrina'
ssh pc2 "$V ctl quit >/dev/null 2>&1; sleep 0.7; systemd-run --user --unit=vitrina-test --collect -E RUST_BACKTRACE=1 ~/vitrina-build/target/release/vitrina --daemon >/dev/null 2>&1; sleep 3; [ \"$1\" = top ] && $V ctl layer top >/dev/null; journalctl --user -u vitrina-test --no-pager -n 5 -o cat"

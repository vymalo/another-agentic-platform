#!/bin/sh
# The one form of a coder pin the tests accept: a tag AND a digest. Sourced by the end-to-ends; `cargo xtask chart render-checks` tests it.
# The same rule is in bin/operator/tests/coder_pin/mod.rs.
# The tag is a build of adam-rs main (sha-<7 hex>) or a release (X.Y.Z, no leading zero, no pre-release).
coder_tag_re='sha-[0-9a-f]{7}|(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)'
coder_pin_re="ghcr\.io/vymalo/another-adam-rs/coder:($coder_tag_re)@sha256:[0-9a-f]{64}"
# coder_pin_ok <reference>: the whole reference is a coder pin.
coder_pin_ok() { printf '%s\n' "$1" | grep -Eqx "$coder_pin_re"; }

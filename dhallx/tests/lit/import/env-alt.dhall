-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: 42
env:DHALL_LIT_UNSET_VAR ? 42

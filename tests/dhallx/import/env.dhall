-- RUN: env DHALL_LIT_TEST_VAR=42 %dhall --normalize < %s | FileCheck %s
-- CHECK: "42"
env:DHALL_LIT_TEST_VAR

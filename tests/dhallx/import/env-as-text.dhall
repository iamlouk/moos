-- RUN: env DHALL_LIT_TEST_VAR=42 %dhall --normalize < %s | FileCheck %s
-- `env:VAR as Text` imports the raw text
-- CHECK: "42"
env:DHALL_LIT_TEST_VAR as Text

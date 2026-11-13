-- RUN: env DHALL_LIT_TEST_VAR=42 %dhall --normalize < %s | FileCheck %s
-- plain `env:VAR` imports the value as Dhall code (standard semantics)
-- CHECK: 42
env:DHALL_LIT_TEST_VAR

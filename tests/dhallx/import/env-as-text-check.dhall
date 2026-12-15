-- RUN: env DHALL_LIT_TEST_VAR=42 %dhall --check < %s | FileCheck %s
-- `env:VAR as Text` typechecks as Text
-- CHECK: Text
env:DHALL_LIT_TEST_VAR as Text

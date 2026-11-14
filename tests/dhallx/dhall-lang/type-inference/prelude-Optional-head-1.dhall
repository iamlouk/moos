-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Optional/head/1A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Optional Natural}}

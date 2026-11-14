-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Optional/head/2A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Optional Natural}}

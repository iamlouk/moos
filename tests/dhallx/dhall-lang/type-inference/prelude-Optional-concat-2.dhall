-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Optional/concat/2A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Optional Natural}}

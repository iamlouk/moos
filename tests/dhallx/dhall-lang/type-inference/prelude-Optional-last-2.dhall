-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/Optional/last/2A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Optional Natural}}

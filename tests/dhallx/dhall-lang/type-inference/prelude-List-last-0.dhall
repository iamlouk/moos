-- RUN: %dhall --check %lang/tests/type-inference/success/prelude/List/last/0A.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Optional Natural}}

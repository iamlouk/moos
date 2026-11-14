-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/ListLengthEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\T : Type -> 0}}

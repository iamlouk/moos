-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorPlusRhsZeroA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Natural -> x}}

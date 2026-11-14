-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorPlusLhsZeroA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Natural -> x}}

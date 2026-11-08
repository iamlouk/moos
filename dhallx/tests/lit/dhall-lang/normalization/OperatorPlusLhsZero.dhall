-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorPlusLhsZeroA.dhall | FileCheck %s

-- CHECK: {{\\x : Natural -> x}}

-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorPlusRhsZeroA.dhall | FileCheck %s

-- CHECK: {{\\x : Natural -> x}}

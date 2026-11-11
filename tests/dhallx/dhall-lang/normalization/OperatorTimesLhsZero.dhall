-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorTimesLhsZeroA.dhall | FileCheck %s

-- CHECK: {{\\x : Natural -> 0}}

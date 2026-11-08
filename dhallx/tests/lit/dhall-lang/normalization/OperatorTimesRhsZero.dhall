-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorTimesRhsZeroA.dhall | FileCheck %s

-- CHECK: {{\\x : Natural -> 0}}

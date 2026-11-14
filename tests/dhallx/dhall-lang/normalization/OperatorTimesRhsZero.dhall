-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorTimesRhsZeroA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Natural -> 0}}

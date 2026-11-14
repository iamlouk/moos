-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorTimesLhsZeroA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Natural -> 0}}

-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorTimesRhsOneA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Natural -> x}}

-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorTimesLhsOneA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Natural -> x}}

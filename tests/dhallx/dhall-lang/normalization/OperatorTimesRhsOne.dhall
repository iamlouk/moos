-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorTimesRhsOneA.dhall | FileCheck %s

-- CHECK: {{\\x : Natural -> x}}

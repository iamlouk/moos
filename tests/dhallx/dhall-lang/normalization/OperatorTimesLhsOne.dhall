-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorTimesLhsOneA.dhall | FileCheck %s

-- CHECK: {{\\x : Natural -> x}}

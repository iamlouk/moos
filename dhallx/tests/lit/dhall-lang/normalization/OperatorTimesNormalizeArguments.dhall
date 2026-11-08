-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorTimesNormalizeArgumentsA.dhall | FileCheck %s

-- CHECK: {{\\x : Natural -> \\y : Natural -> x \* y}}

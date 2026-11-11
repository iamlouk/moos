-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorPlusNormalizeArgumentsA.dhall | FileCheck %s

-- CHECK: {{\\x : Natural -> \\y : Natural -> x \+ y}}

-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorPlusNormalizeArgumentsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Natural -> \\y : Natural -> x \+ y}}

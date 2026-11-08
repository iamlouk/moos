-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/SomeNormalizeArgumentsA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> \\y : Bool -> Some x}}

-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IfAlternativesIdenticalA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> \\y : Natural -> y}}

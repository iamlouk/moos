-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/IfAlternativesIdenticalA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Bool -> \\y : Natural -> y}}

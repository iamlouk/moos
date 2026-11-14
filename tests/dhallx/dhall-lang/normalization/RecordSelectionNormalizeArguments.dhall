-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/RecordSelectionNormalizeArgumentsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : [{] a : Bool [}] -> \\y : [{] a : Bool [}] -> x\.a}}

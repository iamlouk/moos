-- RUN: %dhall --parse %lang/tests/parser/success/binaryA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Bool -> \\x : Bool -> [{] example0 = 0, example1 = 2, example2 = -25, example3 = \+4, example4 = x@1 [}]}}

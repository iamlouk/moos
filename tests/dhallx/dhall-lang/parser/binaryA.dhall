-- RUN: %dhall --parse %lang/tests/parser/success/binaryA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Bool -> \\x : Bool -> [{] example0 = 0 b0, example1 = 0 b10, example2 = 0 b11001, example3 = 0 b100, example4 = x b01 [}]}}

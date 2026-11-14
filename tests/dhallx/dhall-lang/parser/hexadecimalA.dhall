-- RUN: %dhall --parse %lang/tests/parser/success/hexadecimalA.dhall | FileCheck %s

-- CHECK: {{\\x : Bool -> \\x : Bool -> [{] example0 = 255, example1 = 0 x1A10, example2 = x@1 [}]}}

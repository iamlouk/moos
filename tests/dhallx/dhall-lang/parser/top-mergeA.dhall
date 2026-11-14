-- RUN: %dhall --parse %lang/tests/parser/success/mergeA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : <> -> [{] bar = merge [{]=[}] x : Integer, foo = merge [{] Left = \\b : Bool -> b, Right = Natural/even [}] \(<Left : Bool \| Right : Natural>\.Left True\) [}]}}

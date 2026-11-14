-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorListConcatenateLhsEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\T : Type -> \\x : List T -> x}}

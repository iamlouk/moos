-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorListConcatenateLhsEmptyA.dhall | FileCheck %s

-- CHECK: {{\\T : Type -> \\x : List T -> x}}

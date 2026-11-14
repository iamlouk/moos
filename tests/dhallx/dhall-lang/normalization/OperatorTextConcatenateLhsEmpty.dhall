-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorTextConcatenateLhsEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Text -> x}}

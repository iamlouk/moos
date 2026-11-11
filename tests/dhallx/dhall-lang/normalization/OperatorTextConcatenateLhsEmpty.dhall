-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorTextConcatenateLhsEmptyA.dhall | FileCheck %s

-- CHECK: {{\\x : Text -> x}}

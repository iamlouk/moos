-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorTextConcatenateLhsNonEmptyA.dhall | FileCheck %s

-- CHECK: {{\\x : Text -> "hai\$[{]x[}]"}}

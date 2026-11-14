-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorTextConcatenateLhsNonEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Text -> "hai\$[{]x[}]"}}

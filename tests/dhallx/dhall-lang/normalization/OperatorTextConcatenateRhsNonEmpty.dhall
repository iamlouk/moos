-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorTextConcatenateRhsNonEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Text -> "\$[{]x[}]hai"}}

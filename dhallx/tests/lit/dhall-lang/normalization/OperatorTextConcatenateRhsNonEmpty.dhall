-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorTextConcatenateRhsNonEmptyA.dhall | FileCheck %s

-- CHECK: {{\\x : Text -> "\$[{]x[}]hai"}}

-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorTextConcatenateRhsEmptyA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\\x : Text -> x}}

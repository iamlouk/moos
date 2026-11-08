-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorTextConcatenateRhsEmptyA.dhall | FileCheck %s

-- CHECK: {{\\x : Text -> x}}

-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorTextConcatenateTextTextA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{"xy"}}

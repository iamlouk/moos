-- RUN: %dhall --normalize %lang/tests/normalization/success/unit/OperatorTextConcatenateTextTextA.dhall | FileCheck %s

-- CHECK: {{"xy"}}

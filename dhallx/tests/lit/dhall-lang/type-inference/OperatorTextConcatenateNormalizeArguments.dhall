-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorTextConcatenateNormalizeArgumentsA.dhall | FileCheck %s

-- CHECK: {{Text}}

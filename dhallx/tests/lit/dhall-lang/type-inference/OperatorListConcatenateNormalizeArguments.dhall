-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorListConcatenateNormalizeArgumentsA.dhall | FileCheck %s

-- CHECK: {{List Bool}}

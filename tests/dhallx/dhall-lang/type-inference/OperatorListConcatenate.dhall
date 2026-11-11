-- RUN: %dhall --check %lang/tests/type-inference/success/unit/OperatorListConcatenateA.dhall | FileCheck %s

-- CHECK: {{List Bool}}

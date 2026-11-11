-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ListLiteralNormalizeArgumentsA.dhall | FileCheck %s

-- CHECK: {{List Bool}}

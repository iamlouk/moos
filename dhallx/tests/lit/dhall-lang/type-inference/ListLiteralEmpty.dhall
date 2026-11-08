-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ListLiteralEmptyA.dhall | FileCheck %s

-- CHECK: {{List Bool}}

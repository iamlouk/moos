-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ListLiteralOneA.dhall | FileCheck %s

-- CHECK: {{List Bool}}

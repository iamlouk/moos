-- RUN: %dhall --check %lang/tests/type-inference/success/unit/NaturalLiteralA.dhall | FileCheck %s

-- CHECK: {{Natural}}

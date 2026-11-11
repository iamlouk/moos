-- RUN: %dhall --check %lang/tests/type-inference/success/unit/TextLiteralNormalizeArgumentsA.dhall | FileCheck %s

-- CHECK: {{Text}}

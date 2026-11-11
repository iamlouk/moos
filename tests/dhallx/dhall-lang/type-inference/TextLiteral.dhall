-- RUN: %dhall --check %lang/tests/type-inference/success/unit/TextLiteralA.dhall | FileCheck %s

-- CHECK: {{Text}}

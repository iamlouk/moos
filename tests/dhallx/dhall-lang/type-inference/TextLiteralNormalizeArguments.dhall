-- RUN: %dhall --check %lang/tests/type-inference/success/unit/TextLiteralNormalizeArgumentsA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Text}}

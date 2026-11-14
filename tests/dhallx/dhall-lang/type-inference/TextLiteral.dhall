-- RUN: %dhall --check %lang/tests/type-inference/success/unit/TextLiteralA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Text}}

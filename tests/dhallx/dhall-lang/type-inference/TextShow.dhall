-- RUN: %dhall --check %lang/tests/type-inference/success/unit/TextShowA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Text -> Text}}

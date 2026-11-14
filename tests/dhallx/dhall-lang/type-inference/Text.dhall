-- RUN: %dhall --check %lang/tests/type-inference/success/unit/TextA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type}}

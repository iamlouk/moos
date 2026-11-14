-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ShowConstructorOptionalA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Text}}

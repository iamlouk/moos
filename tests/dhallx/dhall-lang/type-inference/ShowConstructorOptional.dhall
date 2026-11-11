-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ShowConstructorOptionalA.dhall | FileCheck %s

-- CHECK: {{Text}}

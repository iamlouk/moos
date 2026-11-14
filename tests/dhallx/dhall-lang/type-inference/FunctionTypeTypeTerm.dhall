-- RUN: %dhall --check %lang/tests/type-inference/success/unit/FunctionTypeTypeTermA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{Type}}

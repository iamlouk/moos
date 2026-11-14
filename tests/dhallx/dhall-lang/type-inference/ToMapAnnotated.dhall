-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ToMapAnnotatedA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{List [{] mapKey : Text, mapValue : Natural [}]}}

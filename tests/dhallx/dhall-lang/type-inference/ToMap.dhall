-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ToMapA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{List [{] mapKey : Text, mapValue : Natural [}]}}

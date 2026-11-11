-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ToMapA.dhall | FileCheck %s

-- CHECK: {{List [{] mapKey : Text, mapValue : Natural [}]}}

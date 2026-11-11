-- RUN: %dhall --check %lang/tests/type-inference/success/unit/ToMapAnnotatedA.dhall | FileCheck %s

-- CHECK: {{List [{] mapKey : Text, mapValue : Natural [}]}}

-- RUN: %dhall --parse %lang/tests/parser/success/unit/CompletionA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{\(T\.default // r : T\.Type\)}}

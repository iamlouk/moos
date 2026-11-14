-- RUN: %dhall --parse %lang/tests/parser/success/unit/CompletionA.dhall | FileCheck %s

-- CHECK: {{\(T\.default // r : T\.Type\)}}

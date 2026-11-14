-- RUN: %dhall --parse %lang/tests/parser/success/reservedPrefixA.dhall | FileCheck %s

-- CHECK: {{let TypeSynonym = Integer in \(1 : TypeSynonym\)}}

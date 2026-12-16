-- RUN: %dhall --parse %lang/tests/parser/success/reservedPrefixA.dhall | FileCheck --match-full-lines %s

-- CHECK: {{let TypeSynonym = Integer in \(\+1 : TypeSynonym\)}}

// Tests of menu/src/modifier_names.h, the Qt::Key -> D-Bus key-name mapping used by KeysService.
#include <QtTest>

#include "../src/modifier_names.h"

class TestModifierNames : public QObject
{
    Q_OBJECT
private Q_SLOTS:
    void knownModifiers();
    void otherKeysHaveNoName();
};

void TestModifierNames::knownModifiers()
{
    QCOMPARE(modifierName(Qt::Key_Alt), QStringLiteral("alt"));
    QCOMPARE(modifierName(Qt::Key_Control), QStringLiteral("control"));
    QCOMPARE(modifierName(Qt::Key_Shift), QStringLiteral("shift"));
    QCOMPARE(modifierName(Qt::Key_Meta), QStringLiteral("meta"));
    QCOMPARE(modifierName(Qt::Key_AltGr), QStringLiteral("altgr"));
}

void TestModifierNames::otherKeysHaveNoName()
{
    QVERIFY(modifierName(Qt::Key_A).isEmpty());
    QVERIFY(modifierName(Qt::Key_CapsLock).isEmpty());
}

QTEST_APPLESS_MAIN(TestModifierNames)

#include "tst_modifier_names.moc"

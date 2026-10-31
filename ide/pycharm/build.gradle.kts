plugins {
    java
    id("org.jetbrains.intellij.platform") version "2.5.0"
}

group = "me.astrea"
version = "1.0.0"

repositories {
    mavenCentral()
    intellijPlatform {
        defaultRepositories()
    }
}

dependencies {
    intellijPlatform {
        // PC = PyCharm Community; plugin itself needs only the platform + lang modules
        create("PC", "2025.2")
    }
}

java {
    toolchain {
        languageVersion = JavaLanguageVersion.of(21)
    }
}

intellijPlatform {
    pluginConfiguration {
        version = project.version.toString()
        ideaVersion {
            sinceBuild = "243"
            // no upper bound: the plugin uses only stable base APIs
            untilBuild = provider { null }
        }
    }
}

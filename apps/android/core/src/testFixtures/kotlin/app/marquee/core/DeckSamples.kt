package app.marquee.core

import app.marquee.core.client.CoreJson
import app.marquee.core.model.DeckCard
import app.marquee.core.model.DeckCover
import app.marquee.core.model.DeckFact
import app.marquee.core.model.DeckLayout
import app.marquee.core.model.DeckList
import app.marquee.core.model.DeckMap
import app.marquee.core.model.DeckRow
import app.marquee.core.model.DeckScore
import app.marquee.core.model.DeckSpan
import app.marquee.core.model.DeckStrip
import app.marquee.core.model.DeckView

/**
 * Loading deck cards as the core sends them (plans/loading-deck-build.md 2), from the approved mock's data
 * (design/loading-ideas/deck-data.js: Blade Runner, and Breaking Bad's pilot), as the web's e2e samples hold them:
 * a split crew card, the reception card, the where card with its map, the book, a career moment and an episode.
 */
object DeckSamples {
    val crew =
        DeckCard(
            kind = "crew",
            layout = DeckLayout.Split,
            eyebrow = "Director",
            title = "Ridley Scott",
            big = true,
            body = "Has the last word on what the film is: the performances, the shots, the cut.",
            chips = listOf("Nominated for the Saturn Award for Best Director, 1983"),
            list =
                DeckList(
                    "Also directed",
                    listOf(DeckRow("Gladiator", "2000"), DeckRow("Alien", "1979"), DeckRow("The Martian", "2015")),
                ),
            dwellMs = 8_100,
        )

    val reception =
        DeckCard(
            kind = "reception",
            layout = DeckLayout.Stack,
            eyebrow = "How it was received",
            big = false,
            scores =
                listOf(
                    DeckScore("8.1/10", "IMDb"),
                    DeckScore("84/100", "Metacritic", "15 reviews, as of January 2026"),
                    DeckScore("89%", "Rotten Tomatoes", "132 reviews, as of January 2026"),
                    DeckScore("79%", "TMDB", "16 thousand votes"),
                    DeckScore("80%", "Trakt", "30 thousand votes"),
                ),
            lines =
                listOf(
                    won("BAFTA Award for Best Cinematography"),
                    won("BAFTA Award for Best Production Design"),
                    listOf(DeckSpan("2 Academy Award nominations", false)),
                    listOf(
                        DeckSpan("Budget ", false),
                        DeckSpan("28 million US dollars", true),
                        DeckSpan(", as given on Wikidata", false),
                    ),
                ),
            dwellMs = 10_000,
        )

    val where =
        DeckCard(
            kind = "where",
            layout = DeckLayout.Split,
            eyebrow = "Made in the United States and Hong Kong",
            big = false,
            facts =
                listOf(
                    DeckFact("1. United States", "25 June 1982"),
                    DeckFact("2. Sweden", "10 September 1982"),
                    DeckFact("3. Denmark", "24 September 1982"),
                    DeckFact("4. Germany", "14 October 1982"),
                ),
            map = CoreJson.decodeFromString(DeckMap.serializer(), WHERE_MAP),
            dwellMs = 6_800,
        )

    val page =
        DeckCard(
            kind = "page",
            layout = DeckLayout.Cover,
            eyebrow = "Based on the book",
            title = "Do Androids Dream of Electric Sheep?",
            big = false,
            body = "by Philip K. Dick, 1968. Screenplay by Hampton Fancher and David Peoples.",
            cover = DeckCover("Do Androids Dream of Electric Sheep?", "Philip K. Dick"),
            dwellMs = 6_400,
        )

    val career =
        DeckCard(
            kind = "career",
            layout = DeckLayout.Stack,
            eyebrow = "Where they were",
            big = false,
            lines =
                listOf(
                    listOf(DeckSpan("Ridley Scott made it after The Duellists (1977) and Alien (1979).", false)),
                    listOf(
                        DeckSpan("Harrison Ford was 39 when it came out, a year after Raiders of the Lost Ark.", false),
                    ),
                ),
            dwellMs = 6_100,
        )

    val episode =
        DeckCard(
            kind = "episode",
            layout = DeckLayout.Stack,
            eyebrow = "Season 1, episode 1 of 7",
            title = "Pilot",
            big = false,
            strip = DeckStrip(0, 7),
            facts =
                listOf(
                    DeckFact("First aired", "20 January 2008, AMC"),
                    DeckFact("Written and directed by", "Vince Gilligan"),
                    DeckFact("Cinematography", "John Toll"),
                ),
            dwellMs = 6_500,
        )

    fun view(
        card: DeckCard,
        index: Int = 0,
        count: Int = 4,
        hold: Boolean = false,
    ) = DeckView(card, index, count, hold)

    /** [view] as a playback snapshot carries it, for a scripted core. */
    fun json(view: DeckView): String = CoreJson.encodeToString(DeckView.serializer(), view)

    private fun won(award: String) =
        listOf(DeckSpan("Won the ", false), DeckSpan(award, true), DeckSpan(", 1983", false))

    private const val WHERE_MAP =
        """{"x":271,"y":471,"w":918,"h":459,"land":[[1633,317,1820,433,2033,565,1945,591,1795,745,1739,790,""" +
            """1721,798,1639,898,1602,986,1584,949,1502,918,1417,895,1309,866,1362,892,1290,947,1235,878,1235,""" +
            """909,1314,960,1254,1086,1207,1195,1121,1202,1094,1060,1018,996,929,953,965,851,1084,805,1193,837,""" +
            """1178,792,1228,723,1172,771,1135,762,1129,774,1041,757,973,764,1073,654,1144,637,1146,541,1174,""" +
            """442,1287,486,1437,409,1492,387],[509,467,512,546,574,681,635,608,652,692,648,748,613,767,586,788,""" +
            """567,876,515,850,470,899,527,911,527,933,548,953,584,974,620,968,682,975,747,1025,802,1103,727,""" +
            """1218,661,1281,634,1374,603,1286,589,1103,571,1018,568,976,542,967,519,948,433,915,385,850,394,""" +
            """881,370,850,317,760,278,646,167,580,121,627,88,557,93,503,207,456,363,477,481,489],[870,88,873,""" +
            """144,866,151,898,168,934,160,931,210,923,226,912,299,901,325,906,360,908,388,890,398,886,412,898,""" +
            """433,886,444,874,455,882,470,843,488,817,520,798,527,790,553,780,582,761,585,740,567,727,531,717,""" +
            """502,733,472,725,468,713,453,732,449,711,434,709,405,691,361,663,336,628,331,644,306,608,278,652,""" +
            """238,662,188,681,155,722,161,759,157,758,130,804,87],[532,401,536,413,541,398,556,390,565,410,565,""" +
            """422,576,417,581,409,594,419,602,428,602,435,613,431,619,443,633,449,638,456,643,472,633,479,646,""" +
            """489,655,492,663,506,672,507,670,517,660,533,653,527,644,514,637,516,636,524,642,532,650,538,652,""" +
            """541,656,554,654,563,647,560,633,549,641,560,647,568,648,572,632,567,620,560,613,554,615,550,607,""" +
            """544,598,537,598,541,582,543,577,539,581,529,592,529,603,527,601,522,603,515,611,501,609,494,607,""" +
            """489,598,482,587,476,590,472,584,462,579,461,575,456,572,460,561,463,541,459,529,454,519,451,515,""" +
            """445,521,437,513,437,511,419,515,402,521,394,536,388,532,401],[375,402,372,411,384,405,392,415,""" +
            """399,405,404,412,409,430,411,422,407,403,412,400,418,403,424,411,428,429,430,441,439,450,450,458,""" +
            """449,465,440,466,443,473,441,478,431,476,421,472,415,473,404,478,387,481,379,482,376,474,369,470,""" +
            """363,472,356,459,360,457,369,454,377,455,384,452,373,448,361,450,353,449,350,443,363,436,355,436,""" +
            """345,431,350,418,353,410,369,398,375,402],[1007,610,1001,622,1007,620,1013,620,1011,629,1006,638,""" +
            """1012,639,1018,651,1022,653,1025,664,1027,668,1034,670,1033,676,1030,678,1032,683,1027,688,1020,""" +
            """688,1010,690,1007,688,1003,693,998,692,994,695,991,693,999,684,1005,682,996,680,994,677,1000,674,""" +
            """997,669,998,662,1006,663,1007,658,1003,652,996,650,995,647,997,643,995,640,992,645,992,635,989,""" +
            """630,991,619,995,610,1000,611,1007,610]],"points":[{"x":351,"y":818,""" +
            """"label":"Filmed in Los Angeles","main":true},{"x":463,"y":777,"label":"1","main":false},""" +
            """{"x":1109,"y":583,"label":"2","main":false},{"x":1081,"y":638,"label":"3","main":false},""" +
            """{"x":1081,"y":686,"label":"4","main":false}],"route":true}"""
}

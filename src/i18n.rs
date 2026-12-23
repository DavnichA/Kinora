//! Localisation: UI strings, system-language detection and the saved preference.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    En,
    Ru,
    Uk,
    Es,
    Fr,
    De,
    Pt,
    It,
    Zh,
    Ja,
}

pub const ALL: [Lang; 10] = [
    Lang::En,
    Lang::Ru,
    Lang::Uk,
    Lang::Es,
    Lang::Fr,
    Lang::De,
    Lang::Pt,
    Lang::It,
    Lang::Zh,
    Lang::Ja,
];

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Ru => "ru",
            Lang::Uk => "uk",
            Lang::Es => "es",
            Lang::Fr => "fr",
            Lang::De => "de",
            Lang::Pt => "pt",
            Lang::It => "it",
            Lang::Zh => "zh",
            Lang::Ja => "ja",
        }
    }

    pub fn native_name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::Ru => "Русский",
            Lang::Uk => "Українська",
            Lang::Es => "Español",
            Lang::Fr => "Français",
            Lang::De => "Deutsch",
            Lang::Pt => "Português",
            Lang::It => "Italiano",
            Lang::Zh => "中文",
            Lang::Ja => "日本語",
        }
    }

    /// Parses codes like "uk", "uk-UA", "zh_Hans_CN".
    pub fn from_code(code: &str) -> Option<Lang> {
        let lower = code.to_lowercase();
        let primary = lower.split(|c| c == '-' || c == '_' || c == '.').next()?;
        ALL.iter().copied().find(|l| l.code() == primary)
    }
}

pub fn system_lang() -> Lang {
    sys_locale::get_locale()
        .and_then(|l| Lang::from_code(&l))
        .unwrap_or(Lang::En)
}

macro_rules! texts {
    ($($key:ident: $($text:literal),*;)*) => {
        #[derive(Clone, Copy, PartialEq, Debug)]
        pub enum K { $($key),* }
        /// One row per key, columns in the order of [`ALL`].
        const TEXTS: &[[&str; ALL.len()]] = &[$([$($text),*]),*];
    };
}

texts! {
    DropHint: "Drop a video here or open a file", "Перетащите видео сюда или откройте файл", "Перетягніть відео сюди або відкрийте файл", "Arrastra un vídeo aquí o abre un archivo", "Déposez une vidéo ici ou ouvrez un fichier", "Video hierher ziehen oder Datei öffnen", "Arraste um vídeo para cá ou abra um arquivo", "Trascina qui un video o apri un file", "将视频拖到此处或打开文件", "ここに動画をドロップするかファイルを開いてください";
    OpenFile: "Open file", "Открыть файл", "Відкрити файл", "Abrir archivo", "Ouvrir un fichier", "Datei öffnen", "Abrir arquivo", "Apri file", "打开文件", "ファイルを開く";
    OpenFolder: "Open folder", "Открыть папку", "Відкрити папку", "Abrir carpeta", "Ouvrir un dossier", "Ordner öffnen", "Abrir pasta", "Apri cartella", "打开文件夹", "フォルダーを開く";
    Recent: "Recent", "Недавние", "Нещодавні", "Recientes", "Récents", "Zuletzt", "Recentes", "Recenti", "最近播放", "最近使った項目";
    Clear: "Clear", "Очистить", "Очистити", "Borrar", "Effacer", "Leeren", "Limpar", "Svuota", "清空", "消去";
    Playlist: "Playlist", "Плейлист", "Плейлист", "Lista", "Playlist", "Playlist", "Playlist", "Playlist", "播放列表", "プレイリスト";
    Audio: "Audio", "Звук", "Звук", "Audio", "Audio", "Ton", "Áudio", "Audio", "音频", "音声";
    Subtitles: "Subtitles", "Субтитры", "Субтитри", "Subtítulos", "Sous-titres", "Untertitel", "Legendas", "Sottotitoli", "字幕", "字幕";
    Off: "Off", "Выкл.", "Вимк.", "No", "Désactivé", "Aus", "Desligado", "No", "关闭", "オフ";
    LoadSubs: "Load subtitles…", "Загрузить субтитры…", "Завантажити субтитри…", "Cargar subtítulos…", "Charger des sous-titres…", "Untertitel laden…", "Carregar legendas…", "Carica sottotitoli…", "加载字幕…", "字幕を読み込む…";
    SubDelay: "Subtitle delay", "Задержка субтитров", "Затримка субтитрів", "Retraso de subtítulos", "Décalage des sous-titres", "Untertitel-Verzögerung", "Atraso das legendas", "Ritardo sottotitoli", "字幕延迟", "字幕の遅延";
    AudioDelay: "Audio delay", "Задержка звука", "Затримка звуку", "Retraso de audio", "Décalage audio", "Tonverzögerung", "Atraso do áudio", "Ritardo audio", "音频延迟", "音声の遅延";
    Speed: "Speed", "Скорость", "Швидкість", "Velocidad", "Vitesse", "Tempo", "Velocidade", "Velocità", "速度", "速度";
    Info: "Video information", "Информация о видео", "Інформація про відео", "Información del vídeo", "Infos sur la vidéo", "Videoinformationen", "Informações do vídeo", "Informazioni sul video", "视频信息", "動画の情報";
    Settings: "Settings", "Настройки", "Налаштування", "Ajustes", "Réglages", "Einstellungen", "Configurações", "Impostazioni", "设置", "設定";
    Cast: "Play on TV", "Показать на телевизоре", "Показати на телевізорі", "Ver en la TV", "Lire sur la TV", "Auf dem TV abspielen", "Reproduzir na TV", "Riproduci sulla TV", "在电视上播放", "テレビで再生";
    CastSearching: "Looking for TVs…", "Поиск телевизоров…", "Пошук телевізорів…", "Buscando televisores…", "Recherche de téléviseurs…", "Suche nach Fernsehern…", "Procurando TVs…", "Ricerca di TV…", "正在搜索电视…", "テレビを検索中…";
    CastEmpty: "No TVs found. The TV must be on and connected to the same Wi-Fi network.", "Телевизоры не найдены. Телевизор должен быть включён и подключён к той же сети Wi-Fi.", "Телевізори не знайдено. Телевізор має бути ввімкнений і під'єднаний до тієї ж мережі Wi-Fi.", "No se encontraron televisores. La TV debe estar encendida y en la misma red Wi-Fi.", "Aucun téléviseur trouvé. Il doit être allumé et sur le même réseau Wi-Fi.", "Keine Fernseher gefunden. Der Fernseher muss eingeschaltet und im selben WLAN sein.", "Nenhuma TV encontrada. A TV precisa estar ligada e na mesma rede Wi-Fi.", "Nessuna TV trovata. La TV deve essere accesa e sulla stessa rete Wi-Fi.", "未找到电视。电视必须已开机并连接到同一 Wi-Fi 网络。", "テレビが見つかりません。テレビの電源を入れ、同じ Wi-Fi に接続してください。";
    CastNeedVideo: "Open a video first", "Сначала откройте видео", "Спочатку відкрийте відео", "Primero abre un vídeo", "Ouvrez d'abord une vidéo", "Zuerst ein Video öffnen", "Abra um vídeo primeiro", "Apri prima un video", "请先打开视频", "先に動画を開いてください";
    CastingTo: "Playing on", "Воспроизводится на", "Відтворюється на", "Reproduciendo en", "Lecture sur", "Wiedergabe auf", "Reproduzindo em", "In riproduzione su", "正在播放于", "再生先";
    CastConnecting: "Connecting…", "Подключение…", "Підключення…", "Conectando…", "Connexion…", "Verbinden…", "Conectando…", "Connessione…", "正在连接…", "接続中…";
    CastStop: "Stop casting", "Завершить трансляцию", "Завершити трансляцію", "Dejar de transmitir", "Arrêter la diffusion", "Übertragung beenden", "Parar transmissão", "Interrompi trasmissione", "停止投放", "キャストを停止";
    CastDirect: "Original file", "Исходный файл", "Оригінальний файл", "Archivo original", "Fichier d'origine", "Originaldatei", "Arquivo original", "File originale", "原始文件", "元のファイル";
    CastRemux: "Original picture, converted sound", "Исходная картинка, звук преобразован", "Оригінальна картинка, звук перетворено", "Imagen original, audio convertido", "Image d'origine, son converti", "Originalbild, Ton umgewandelt", "Imagem original, áudio convertido", "Immagine originale, audio convertito", "原始画面，音频已转换", "元の映像、音声は変換";
    CastTranscode: "Converted for this TV (H.264)", "Преобразовано для этого ТВ (H.264)", "Перетворено для цього ТВ (H.264)", "Convertido para esta TV (H.264)", "Converti pour cette TV (H.264)", "Für diesen TV umgewandelt (H.264)", "Convertido para esta TV (H.264)", "Convertito per questa TV (H.264)", "已为此电视转换 (H.264)", "このテレビ向けに変換 (H.264)";
    CastNoFfmpeg: "FFmpeg is not installed: only formats the TV supports itself will play.", "FFmpeg не установлен: пойдут только форматы, которые телевизор поддерживает сам.", "FFmpeg не встановлено: працюватимуть лише формати, які телевізор підтримує сам.", "FFmpeg no está instalado: solo funcionarán los formatos que admita la TV.", "FFmpeg n'est pas installé : seuls les formats pris en charge par la TV seront lus.", "FFmpeg ist nicht installiert: Nur vom TV unterstützte Formate werden abgespielt.", "O FFmpeg não está instalado: só funcionam formatos suportados pela TV.", "FFmpeg non è installato: funzioneranno solo i formati supportati dalla TV.", "未安装 FFmpeg：只能播放电视本身支持的格式。", "FFmpeg がないため、テレビが対応する形式のみ再生できます。";
    CastFailed: "Casting stopped", "Трансляция остановлена", "Трансляцію зупинено", "Transmisión detenida", "Diffusion arrêtée", "Übertragung beendet", "Transmissão interrompida", "Trasmissione interrotta", "投放已停止", "キャストが停止しました";
    Fullscreen: "Fullscreen", "Во весь экран", "На весь екран", "Pantalla completa", "Plein écran", "Vollbild", "Tela cheia", "Schermo intero", "全屏", "全画面";
    Previous: "Previous", "Предыдущее", "Попереднє", "Anterior", "Précédent", "Zurück", "Anterior", "Precedente", "上一个", "前へ";
    NextItem: "Next", "Следующее", "Наступне", "Siguiente", "Suivant", "Weiter", "Próximo", "Successivo", "下一个", "次へ";
    Mute: "Mute", "Без звука", "Без звуку", "Silenciar", "Muet", "Stumm", "Mudo", "Muto", "静音", "ミュート";
    Language: "Language", "Язык", "Мова", "Idioma", "Langue", "Sprache", "Idioma", "Lingua", "语言", "言語";
    LangAuto: "System", "Системный", "Системна", "Sistema", "Système", "System", "Sistema", "Sistema", "跟随系统", "システム";
    HdrOutput: "Show HDR on HDR displays", "Показывать HDR на HDR-экранах", "Показувати HDR на HDR-екранах", "Mostrar HDR en pantallas HDR", "Afficher le HDR sur écrans HDR", "HDR auf HDR-Bildschirmen zeigen", "Mostrar HDR em telas HDR", "Mostra HDR sugli schermi HDR", "在 HDR 屏幕上显示 HDR", "HDR ディスプレイで HDR 表示";
    HwDecoding: "Hardware decoding", "Аппаратное декодирование", "Апаратне декодування", "Decodificación por hardware", "Décodage matériel", "Hardware-Dekodierung", "Decodificação por hardware", "Decodifica hardware", "硬件解码", "ハードウェアデコード";
    Resume: "Continue where I left off", "Продолжать с места остановки", "Продовжувати з місця зупинки", "Continuar donde lo dejé", "Reprendre où je me suis arrêté", "An letzter Stelle fortsetzen", "Continuar de onde parei", "Riprendi da dove ho interrotto", "从上次位置继续播放", "前回の位置から再生";
    Shortcuts: "Keyboard shortcuts", "Горячие клавиши", "Гарячі клавіші", "Atajos de teclado", "Raccourcis clavier", "Tastenkürzel", "Atalhos de teclado", "Scorciatoie da tastiera", "键盘快捷键", "キーボードショートカット";
    KeyPlay: "Play / pause", "Пуск / пауза", "Пуск / пауза", "Reproducir / pausa", "Lecture / pause", "Wiedergabe / Pause", "Reproduzir / pausar", "Play / pausa", "播放 / 暂停", "再生 / 一時停止";
    KeySeek: "Back / forward 5 s", "Назад / вперёд 5 с", "Назад / вперед 5 с", "Atrás / adelante 5 s", "Reculer / avancer 5 s", "Zurück / vor 5 s", "Voltar / avançar 5 s", "Indietro / avanti 5 s", "后退 / 前进 5 秒", "5 秒戻る / 進む";
    KeyVolume: "Volume", "Громкость", "Гучність", "Volumen", "Volume", "Lautstärke", "Volume", "Volume", "音量", "音量";
    KeyFrame: "Previous / next frame", "Предыдущий / следующий кадр", "Попередній / наступний кадр", "Fotograma anterior / siguiente", "Image précédente / suivante", "Voriges / nächstes Bild", "Quadro anterior / próximo", "Fotogramma prec. / succ.", "上一帧 / 下一帧", "前 / 次のフレーム";
    DynamicRange: "Dynamic range", "Динамический диапазон", "Динамічний діапазон", "Rango dinámico", "Plage dynamique", "Dynamikumfang", "Faixa dinâmica", "Gamma dinamica", "动态范围", "ダイナミックレンジ";
    Profile: "profile", "профиль", "профіль", "perfil", "profil", "Profil", "perfil", "profilo", "配置", "プロファイル";
    Output: "On this screen", "На этом экране", "На цьому екрані", "En esta pantalla", "Sur cet écran", "Auf diesem Bildschirm", "Nesta tela", "Su questo schermo", "在此屏幕上", "この画面での表示";
    OutputHdr: "HDR", "HDR", "HDR", "HDR", "HDR", "HDR", "HDR", "HDR", "HDR", "HDR";
    OutputTone: "converted to SDR", "преобразовано в SDR", "перетворено на SDR", "convertido a SDR", "converti en SDR", "in SDR umgewandelt", "convertido para SDR", "convertito in SDR", "已转换为 SDR", "SDR に変換";
    Resolution: "Resolution", "Разрешение", "Роздільність", "Resolución", "Résolution", "Auflösung", "Resolução", "Risoluzione", "分辨率", "解像度";
    FrameRate: "Frame rate", "Частота кадров", "Частота кадрів", "Fotogramas por segundo", "Images par seconde", "Bildrate", "Taxa de quadros", "Frequenza fotogrammi", "帧率", "フレームレート";
    VideoCodec: "Video codec", "Видеокодек", "Відеокодек", "Códec de vídeo", "Codec vidéo", "Videocodec", "Codec de vídeo", "Codec video", "视频编码", "映像コーデック";
    Color: "Colour", "Цвет", "Колір", "Color", "Couleur", "Farbe", "Cor", "Colore", "色彩", "色";
    Peak: "Peak brightness", "Пиковая яркость", "Пікова яскравість", "Brillo máximo", "Luminosité maximale", "Spitzenhelligkeit", "Brilho máximo", "Luminosità di picco", "峰值亮度", "最大輝度";
    Nits: "nits", "нит", "ніт", "nits", "nits", "Nits", "nits", "nit", "尼特", "ニト";
    Decoder: "Decoding", "Декодирование", "Декодування", "Decodificación", "Décodage", "Dekodierung", "Decodificação", "Decodifica", "解码", "デコード";
    Hardware: "hardware", "аппаратное", "апаратне", "hardware", "matériel", "Hardware", "hardware", "hardware", "硬件", "ハードウェア";
    Software: "software", "программное", "програмне", "software", "logiciel", "Software", "software", "software", "软件", "ソフトウェア";
    Container: "Container", "Контейнер", "Контейнер", "Contenedor", "Conteneur", "Container", "Contêiner", "Contenitore", "容器", "コンテナ";
    FileSize: "File size", "Размер файла", "Розмір файлу", "Tamaño", "Taille du fichier", "Dateigröße", "Tamanho", "Dimensione file", "文件大小", "ファイルサイズ";
    Location: "Location", "Расположение", "Розташування", "Ubicación", "Emplacement", "Speicherort", "Local", "Posizione", "位置", "場所";
    Bit: "bit", "бит", "біт", "bits", "bits", "Bit", "bits", "bit", "位", "ビット";
    VideoTab: "Video", "Видео", "Відео", "Vídeo", "Vidéo", "Video", "Vídeo", "Video", "视频", "映像";
    VideoTrack: "Video track", "Видеодорожка", "Відеодоріжка", "Pista de vídeo", "Piste vidéo", "Videospur", "Faixa de vídeo", "Traccia video", "视频轨道", "映像トラック";
    AudioTrack: "Audio track", "Аудиодорожка", "Аудіодоріжка", "Pista de audio", "Piste audio", "Tonspur", "Faixa de áudio", "Traccia audio", "音频轨道", "音声トラック";
    SecondSubs: "Second subtitles", "Вторые субтитры", "Другі субтитри", "Segundos subtítulos", "Seconds sous-titres", "Zweite Untertitel", "Segundas legendas", "Secondi sottotitoli", "第二字幕", "第 2 字幕";
    Aspect: "Aspect ratio", "Соотношение сторон", "Співвідношення сторін", "Relación de aspecto", "Format d'image", "Seitenverhältnis", "Proporção da tela", "Proporzioni", "宽高比", "アスペクト比";
    Crop: "Crop", "Кадрирование", "Кадрування", "Recorte", "Recadrage", "Zuschneiden", "Corte", "Ritaglio", "裁剪", "切り抜き";
    Rotation: "Rotation", "Поворот", "Поворот", "Rotación", "Rotation", "Drehung", "Rotação", "Rotazione", "旋转", "回転";
    Deinterlace: "Deinterlacing", "Деинтерлейсинг", "Деінтерлейсинг", "Desentrelazado", "Désentrelacement", "Deinterlacing", "Desentrelaçamento", "Deinterlacciamento", "去隔行", "インターレース解除";
    Picture: "Picture", "Изображение", "Зображення", "Imagen", "Image", "Bild", "Imagem", "Immagine", "画面", "画質";
    Brightness: "Brightness", "Яркость", "Яскравість", "Brillo", "Luminosité", "Helligkeit", "Brilho", "Luminosità", "亮度", "明るさ";
    Contrast: "Contrast", "Контраст", "Контраст", "Contraste", "Contraste", "Kontrast", "Contraste", "Contrasto", "对比度", "コントラスト";
    Saturation: "Saturation", "Насыщенность", "Насиченість", "Saturación", "Saturation", "Sättigung", "Saturação", "Saturazione", "饱和度", "彩度";
    Gamma: "Gamma", "Гамма", "Гамма", "Gamma", "Gamma", "Gamma", "Gama", "Gamma", "伽马", "ガンマ";
    Hue: "Hue", "Оттенок", "Відтінок", "Tono", "Teinte", "Farbton", "Matiz", "Tonalità", "色调", "色相";
    Equalizer: "Equalizer", "Эквалайзер", "Еквалайзер", "Ecualizador", "Égaliseur", "Equalizer", "Equalizador", "Equalizzatore", "均衡器", "イコライザー";
    LoadAudio: "Load audio track…", "Подключить аудиодорожку…", "Під'єднати аудіодоріжку…", "Cargar pista de audio…", "Charger une piste audio…", "Tonspur laden…", "Carregar faixa de áudio…", "Carica traccia audio…", "加载音轨…", "音声トラックを読み込む…";
    FindOnline: "Search online…", "Найти онлайн…", "Знайти онлайн…", "Buscar en línea…", "Rechercher en ligne…", "Online suchen…", "Buscar online…", "Cerca online…", "在线搜索…", "オンラインで検索…";
    Position: "Position", "Позиция", "Позиція", "Posición", "Position", "Position", "Posição", "Posizione", "位置", "位置";
    TextStyle: "Text style", "Стиль текста", "Стиль тексту", "Estilo del texto", "Style du texte", "Textstil", "Estilo do texto", "Stile del testo", "文字样式", "文字スタイル";
    Font: "Font", "Шрифт", "Шрифт", "Fuente", "Police", "Schrift", "Fonte", "Carattere", "字体", "フォント";
    Size: "Size", "Размер", "Розмір", "Tamaño", "Taille", "Größe", "Tamanho", "Dimensione", "大小", "サイズ";
    Outline: "Outline", "Граница", "Межа", "Contorno", "Contour", "Kontur", "Contorno", "Contorno", "描边", "縁取り";
    Background: "Background", "Фон", "Тло", "Fondo", "Arrière-plan", "Hintergrund", "Fundo", "Sfondo", "背景", "背景";
    StyleNote: "Subtitles with their own design (ASS) keep it; picture subtitles (PGS, VobSub) cannot be restyled.", "Субтитры с собственным оформлением (ASS) его сохраняют, а графические (PGS, VobSub) изменить нельзя.", "Субтитри з власним оформленням (ASS) його зберігають, а графічні (PGS, VobSub) змінити не можна.", "Los subtítulos con diseño propio (ASS) lo conservan; los gráficos (PGS, VobSub) no se pueden cambiar.", "Les sous-titres avec leur propre style (ASS) le gardent ; ceux en images (PGS, VobSub) ne sont pas modifiables.", "Untertitel mit eigenem Design (ASS) behalten es; grafische (PGS, VobSub) lassen sich nicht ändern.", "Legendas com estilo próprio (ASS) o mantêm; as gráficas (PGS, VobSub) não podem ser alteradas.", "I sottotitoli con stile proprio (ASS) lo mantengono; quelli grafici (PGS, VobSub) non si possono modificare.", "自带样式的字幕 (ASS) 保持不变；图形字幕 (PGS、VobSub) 无法更改。", "独自デザインの字幕 (ASS) はそのまま、画像字幕 (PGS、VobSub) は変更できません。";
    AsIs: "Original", "Обычное", "Звичайне", "Original", "Original", "Original", "Original", "Originale", "原始", "元のまま";
    ByDefault: "default", "по умолчанию", "за замовчуванням", "predeterminada", "par défaut", "Standard", "padrão", "predefinita", "默认", "既定";
    Reset: "Reset", "Сбросить", "Скинути", "Restablecer", "Réinitialiser", "Zurücksetzen", "Redefinir", "Ripristina", "重置", "リセット";
    CastPreparing: "Preparing the video", "Подготовка видео", "Підготовка відео", "Preparando el vídeo", "Préparation de la vidéo", "Video wird vorbereitet", "Preparando o vídeo", "Preparazione del video", "正在准备视频", "動画を準備中";
    CastQuality: "Quality on the TV", "Качество на телевизоре", "Якість на телевізорі", "Calidad en la TV", "Qualité sur la TV", "Qualität auf dem TV", "Qualidade na TV", "Qualità sulla TV", "电视画质", "テレビでの画質";
    Auto: "Auto", "Авто", "Авто", "Auto", "Auto", "Auto", "Auto", "Auto", "自动", "自動";
    CastQualityNote: "If the picture stutters on a weak Wi-Fi, choose 1080p or 720p.", "Если на слабом Wi-Fi картинка подтормаживает, выберите 1080p или 720p.", "Якщо на слабкому Wi-Fi картинка пригальмовує, виберіть 1080p або 720p.", "Si la imagen se entrecorta con un Wi-Fi débil, elige 1080p o 720p.", "Si l'image saccade avec un Wi-Fi faible, choisissez 1080p ou 720p.", "Wenn das Bild bei schwachem WLAN ruckelt, 1080p oder 720p wählen.", "Se a imagem travar em um Wi-Fi fraco, escolha 1080p ou 720p.", "Se l'immagine va a scatti con un Wi-Fi debole, scegli 1080p o 720p.", "如果 Wi-Fi 较弱导致卡顿，请选择 1080p 或 720p。", "Wi-Fi が弱く映像が途切れる場合は 1080p か 720p を選んでください。";
    ErrPlay: "Could not play", "Не удалось воспроизвести", "Не вдалося відтворити", "No se pudo reproducir", "Lecture impossible de", "Wiedergabe nicht möglich:", "Não foi possível reproduzir", "Impossibile riprodurre", "无法播放", "再生できません";
    ErrEngine: "The playback engine (libmpv) could not be started", "Не удалось запустить движок воспроизведения (libmpv)", "Не вдалося запустити рушій відтворення (libmpv)", "No se pudo iniciar el motor de reproducción (libmpv)", "Impossible de démarrer le moteur de lecture (libmpv)", "Die Wiedergabe-Engine (libmpv) konnte nicht gestartet werden", "Não foi possível iniciar o mecanismo de reprodução (libmpv)", "Impossibile avviare il motore di riproduzione (libmpv)", "无法启动播放引擎 (libmpv)", "再生エンジン (libmpv) を起動できません";
}

pub fn tr(lang: Lang, key: K) -> &'static str {
    TEXTS[key as usize][lang as usize]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_codes() {
        assert_eq!(Lang::from_code("uk-UA"), Some(Lang::Uk));
        assert_eq!(Lang::from_code("zh_Hans_CN"), Some(Lang::Zh));
        assert_eq!(Lang::from_code("xx"), None);
    }

    #[test]
    fn columns_match_languages() {
        for (i, l) in ALL.iter().enumerate() {
            assert_eq!(*l as usize, i);
        }
        assert!(TEXTS.iter().flatten().all(|t| !t.is_empty()));
        assert_eq!(tr(Lang::Ru, K::OpenFile), "Открыть файл");
        assert_eq!(tr(Lang::Ja, K::Settings), "設定");
    }
}
